//! How skinned meshes deform: the skinning the renderer's shaders do (`skin_centre` in
//! integra-render's `common.wgsl`) on the CPU, what bake prepares for it, and a measure of how
//! well a baked model keeps its shape around its joints across a range of poses ([`measure`]).
//!
//! **Skinning with optimised centres of rotation** (Le & Hodgins, "Real-time Skeletal Skinning
//! with Optimized Centers of Rotation", 2016): each vertex turns by the blend of its bones'
//! rotations (quaternions, as dual-quaternion skinning does, so twisting forearms and bending
//! elbows keep their volume: no candy wrapper, no pinched joint) about its own centre of
//! rotation, which goes where linear blending takes it. The centre ([`crate::Vertex::centre`],
//! baked) is the area-weighted average of the surface whose weights are like the vertex's: on a
//! joint's band it sits on the bone's axis inside the limb, so the band rolls round the joint like
//! a sleeve instead of bulging out as dual quaternions do when a shoulder or knee bends far, or
//! collapsing as linear blending does. A vertex on one bone moves rigidly with it, whatever its
//! centre. Both [`Skinning::Linear`] and [`Skinning::DualQuaternion`] are here for comparison.
//!
//! **Clothes follow the skin** (`finish_parts`): a surface baked from parts that sits on an
//! imported body (a sleeve, trousers, a collar) takes the weights of the body's surface under it,
//! so cloth and skin move as one and the skin culled under the cloth never shows through; parts
//! standing away from the body (gear, a scabbard, a hat brim) keep the weights their blends gave.

use std::collections::HashMap;

use integra_math::ease::smoothstep;
use integra_math::vec::weld_key;

use crate::bake::{Baked, Vertex};
use crate::math::{Quat, Rigid, V3};
use crate::pose::{Pose, RANGE, range_of_motion};
use crate::recipe::Skeleton;

/// A rigid transform as a unit dual quaternion: `real` the rotation, `dual` half the translation
/// times it (`dual = ½ t · real`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DualQuat {
    pub real: Quat,
    pub dual: Quat,
}

impl DualQuat {
    pub fn from_rigid(r: &Rigid) -> DualQuat {
        let q = r.rotation.normalize();
        let t = Quat { x: r.translation.x, y: r.translation.y, z: r.translation.z, w: 0.0 };
        let d = t * q;
        DualQuat { real: q, dual: Quat { x: d.x * 0.5, y: d.y * 0.5, z: d.z * 0.5, w: d.w * 0.5 } }
    }
}

/// How a vertex's bone transforms combine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skinning {
    /// Linear blend skinning: the weighted average of the bones' matrices.
    Linear,
    /// Dual-quaternion skinning.
    DualQuaternion,
    /// Blended rotation about the vertex's centre of rotation (what the renderer does).
    CentreOfRotation,
}

/// Rest → posed model space, per bone ([`crate::pose::skinning`]), for a one-off pose.
pub fn bone_skinning(pose: &Pose, baked: &Baked) -> Vec<Rigid> {
    let mut skinning = Vec::new();
    pose.skinning_into(&baked.skeleton, &mut Vec::new(), &mut skinning);
    skinning
}

/// The weights' blend of the bones' rotations, each the short way round from the first.
fn blended_rotation(bones: &[Rigid], joints: [u8; 4], w: [f32; 4]) -> Quat {
    let get = |s: usize| bones.get(joints[s] as usize).map_or(Quat::IDENTITY, |b| b.rotation);
    let first = get(0);
    let mut sum = Quat { x: 0.0, y: 0.0, z: 0.0, w: 0.0 };
    for (s, &weight) in w.iter().enumerate() {
        let q = get(s);
        let k = if q.dot(first) < 0.0 { -weight } else { weight };
        sum = Quat { x: sum.x + q.x * k, y: sum.y + q.y * k, z: sum.z + q.z * k, w: sum.w + q.w * k };
    }
    if sum.dot(sum) < 1e-16 { first } else { sum.normalize() }
}

/// One vertex (`p`, rest pose; `centre` its centre of rotation) skinned by `bones` with
/// `(joints, weights)` (weights /255).
pub fn skin_point(bones: &[Rigid], joints: [u8; 4], weights: [u8; 4], p: V3, centre: V3, how: Skinning) -> V3 {
    let w = weights.map(|w| w as f32 / 255.0);
    let linear = |q: V3| {
        (0..4)
            .filter(|&s| w[s] > 0.0)
            .fold(V3::ZERO, |acc, s| acc + bones.get(joints[s] as usize).map_or(q, |b| b.apply(q)) * w[s])
    };
    match how {
        Skinning::Linear => linear(p),
        Skinning::CentreOfRotation => blended_rotation(bones, joints, w).rotate(p - centre) + linear(centre),
        Skinning::DualQuaternion => {
            let get = |s: usize| DualQuat::from_rigid(bones.get(joints[s] as usize).unwrap_or(&Rigid::IDENTITY));
            let first = get(0).real;
            let (mut r, mut d) = ([0.0f32; 4], [0.0f32; 4]);
            for (s, &weight) in w.iter().enumerate() {
                let q = get(s);
                let sign = if q.real.dot(first) < 0.0 { -weight } else { weight };
                for (acc, v) in r.iter_mut().zip([q.real.x, q.real.y, q.real.z, q.real.w]) {
                    *acc += v * sign;
                }
                for (acc, v) in d.iter_mut().zip([q.dual.x, q.dual.y, q.dual.z, q.dual.w]) {
                    *acc += v * sign;
                }
            }
            let len = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2] + r[3] * r[3]).sqrt().max(1e-8);
            let real = Quat { x: r[0] / len, y: r[1] / len, z: r[2] / len, w: r[3] / len };
            let (dv, dw) = (V3::new(d[0], d[1], d[2]) / len, d[3] / len);
            let rv = V3::new(real.x, real.y, real.z);
            let t = (dv * real.w - rv * dw + rv.cross(dv)) * 2.0;
            real.rotate(p) + t
        }
    }
}

/// Every vertex of `baked` in `pose`.
pub fn skin(baked: &Baked, pose: &Pose, how: Skinning) -> Vec<V3> {
    let bones = bone_skinning(pose, baked);
    baked
        .vertices
        .iter()
        .map(|v| skin_point(&bones, v.joints, v.weights, V3::from(v.position), V3::from(v.centre), how))
        .collect()
}

// ---- at bake ----------------------------------------------------------------------------------

/// A point of an imported body's surface, before parts cull it: what clothes over it follow.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SkinPoint {
    pub position: V3,
    /// `(bone, weight)`, strongest first; unused slots weigh 0.
    pub bones: [(u8, f32); 4],
    pub centre: V3,
}

/// Clothes within this distance (metres) of an imported body's surface move with it entirely...
const FOLLOW_NEAR: f32 = 0.03;
/// ...and from this far away keep their own weights.
const FOLLOW_FAR: f32 = 0.08;

/// A part whose surface lies this much (share of its vertices) within [`FOLLOW_NEAR`] of the
/// body is worn (a garment) and follows the skin; one mostly away from it is gear and keeps its
/// own weights even where it touches the body (a gourd on the back).
const WORN_FROM: f32 = 0.3;
const WORN_FULLY: f32 = 0.6;
/// Rounds of smoothing how worn the surface is, across part boundaries.
const WORN_SMOOTHING: usize = 8;

/// Bake's last step for the surface made from parts (`vertices`, `indices` into them, each
/// vertex's part in `owners`): where it is worn on the imported `skin` it takes the skin's
/// weights and centres of rotation, so cloth and skin under it move as one; elsewhere its own
/// blend weights get their own centres.
pub(crate) fn finish_parts(
    skeleton: &Skeleton,
    vertices: &mut [Vertex],
    indices: &[u32],
    owners: &[usize],
    skin: &[SkinPoint],
) {
    let triangles: Vec<[u32; 3]> = indices.as_chunks::<3>().0.to_vec();
    let follow = follow_skin(skeleton, vertices, &triangles, owners, skin);
    let positions: Vec<V3> = vertices.iter().map(|v| V3::from(v.position)).collect();
    let weights: Vec<Vec<(u8, f32)>> = vertices.iter().map(quantised).collect();
    let own = centres_of_rotation(&positions, &weights, &triangles);
    for ((v, c), f) in vertices.iter_mut().zip(own).zip(follow) {
        v.centre = match f {
            Some((k, skin_centre)) => c.lerp(skin_centre, k).to_array(),
            None => c.to_array(),
        };
    }
}

fn quantised(v: &Vertex) -> Vec<(u8, f32)> {
    (0..4).filter(|&s| v.weights[s] > 0).map(|s| (v.joints[s], v.weights[s] as f32 / 255.0)).collect()
}

/// Moves the weights of worn vertices towards the skin's under them; per vertex, how far (0..1)
/// and the skin's centre of rotation there. A vertex takes only skin bones on its own bones' line
/// (their ancestors and descendants): a tunic's hem over the thighs follows the hips, not the
/// legs, which would tear it apart.
fn follow_skin(
    skeleton: &Skeleton,
    vertices: &mut [Vertex],
    triangles: &[[u32; 3]],
    owners: &[usize],
    skin: &[SkinPoint],
) -> Vec<Option<(f32, V3)>> {
    if skin.is_empty() || vertices.is_empty() {
        return vec![None; vertices.len()];
    }
    let grid = Grid::new(skin, 0.02);
    let found: Vec<Vec<(f32, u32)>> = vertices.iter().map(|v| grid.nearest(skin, V3::from(v.position))).collect();
    // Per part, how much of it is worn on the body.
    let parts = owners.iter().copied().max().map_or(0, |m| m + 1);
    let mut near_count = vec![(0usize, 0usize); parts];
    for (near, &owner) in found.iter().zip(owners) {
        let c = &mut near_count[owner];
        c.1 += 1;
        if near.first().is_some_and(|n| n.0 < FOLLOW_NEAR) {
            c.0 += 1;
        }
    }
    let worn: Vec<f32> =
        near_count.iter().map(|&(n, t)| smoothstep(WORN_FROM, WORN_FULLY, n as f32 / t.max(1) as f32)).collect();
    // Per vertex, smoothed over the surface: where a garment meets gear (or two garments meet)
    // the weights change gradually, and vertices doubled along material edges agree.
    let positions: Vec<V3> = vertices.iter().map(|v| V3::from(v.position)).collect();
    let (id, neighbours) = welded_neighbours(&positions, triangles, |_| true);
    let mut smooth = vec![0.0f32; neighbours.len()];
    for (i, &owner) in owners.iter().enumerate() {
        smooth[id[i] as usize] = worn[owner];
    }
    for _ in 0..WORN_SMOOTHING {
        smooth = (0..smooth.len())
            .map(|w| {
                let ns = &neighbours[w];
                if ns.is_empty() {
                    return smooth[w];
                }
                smooth[w] * 0.5 + ns.iter().map(|&o| smooth[o as usize]).sum::<f32>() / ns.len() as f32 * 0.5
            })
            .collect();
    }
    let mut out = Vec::with_capacity(vertices.len());
    for (i, (v, near)) in vertices.iter_mut().zip(found).enumerate() {
        let worn_here = smooth[id[i] as usize];
        let Some(&(nearest, _)) = near.first() else {
            out.push(None);
            continue;
        };
        let mut follow = (1.0 - smoothstep(FOLLOW_NEAR, FOLLOW_FAR, nearest)) * worn_here;
        if follow <= 0.0 {
            out.push(None);
            continue;
        }
        let own = quantised(v);
        let in_line = |b: u8| own.iter().any(|&(o, _)| lineal(skeleton, o as usize, b as usize));
        // Inverse-distance blend of the skin within a centimetre of the nearest.
        let mut blend: Vec<(u8, f32)> = Vec::new();
        let (mut total, mut centre) = (0.0, V3::ZERO);
        for &(d, i) in near.iter().filter(|(d, _)| *d <= nearest + 0.01) {
            let k = 1.0 / (d + 0.003);
            let s = &skin[i as usize];
            total += k;
            centre += s.centre * k;
            for &(b, w) in s.bones.iter().filter(|b| b.1 > 0.0 && in_line(b.0)) {
                match blend.iter_mut().find(|(x, _)| *x == b) {
                    Some(e) => e.1 += w * k,
                    None => blend.push((b, w * k)),
                }
            }
        }
        // Where the skin is mostly on other lines, follow it only that much.
        let kept: f32 = blend.iter().map(|b| b.1).sum::<f32>() / total;
        if kept <= 1e-4 {
            out.push(None);
            continue;
        }
        follow *= kept;
        let mut mixed: Vec<(u8, f32)> = blend.iter().map(|&(b, w)| (b, w / (total * kept) * follow)).collect();
        for (b, w) in own {
            let w = w * (1.0 - follow);
            match mixed.iter_mut().find(|(x, _)| *x == b) {
                Some(e) => e.1 += w,
                None => mixed.push((b, w)),
            }
        }
        mixed.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        mixed.truncate(4);
        let sum: f32 = mixed.iter().map(|m| m.1).sum::<f32>().max(1e-12);
        let list: Vec<(usize, f32)> = mixed.iter().map(|&(b, w)| (b as usize, w / sum)).collect();
        (v.joints, v.weights) = crate::bake::quantise_weights(&list);
        // The skin's centre fits only weights it had: none where bones were left out.
        out.push(Some((follow * smoothstep(0.9, 1.0, kept), centre / total)));
    }
    out
}

/// Whether `a` and `b` are the same bone or one descends from the other.
pub(crate) fn lineal(skeleton: &Skeleton, a: usize, b: usize) -> bool {
    let descends = |mut x: usize, from: usize| loop {
        if x == from {
            return true;
        }
        match skeleton.bones.get(x).and_then(|bone| bone.parent) {
            Some(p) => x = p,
            None => return false,
        }
    };
    descends(a, b) || descends(b, a)
}

/// The skin's points bucketed into cubic cells (a dense grid over their bounds).
struct Grid {
    origin: V3,
    cell: f32,
    size: [i32; 3],
    /// Per cell, where its points start in `points` (and the next cell's start ends them).
    starts: Vec<u32>,
    points: Vec<u32>,
}

impl Grid {
    fn new(skin: &[SkinPoint], cell: f32) -> Grid {
        let (mut lo, mut hi) = (V3::splat(f32::MAX), V3::splat(f32::MIN));
        for s in skin {
            lo = lo.min(s.position);
            hi = hi.max(s.position);
        }
        let size = [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z].map(|e| (e / cell).floor() as i32 + 1);
        let mut grid = Grid { origin: lo, cell, size, starts: Vec::new(), points: Vec::new() };
        let cells = (size[0] * size[1] * size[2]) as usize;
        let index: Vec<usize> = skin.iter().map(|s| grid.index(grid.key(s.position)).unwrap_or(0)).collect();
        let mut counts = vec![0u32; cells + 1];
        for &c in &index {
            counts[c + 1] += 1;
        }
        for c in 0..cells {
            counts[c + 1] += counts[c];
        }
        let mut fill = counts.clone();
        grid.points = vec![0; skin.len()];
        for (i, &c) in index.iter().enumerate() {
            grid.points[fill[c] as usize] = i as u32;
            fill[c] += 1;
        }
        grid.starts = counts;
        grid
    }

    fn key(&self, p: V3) -> [i32; 3] {
        let d = p - self.origin;
        [d.x, d.y, d.z].map(|c| (c / self.cell).floor() as i32)
    }

    fn index(&self, k: [i32; 3]) -> Option<usize> {
        let inside = (0..3).all(|a| k[a] >= 0 && k[a] < self.size[a]);
        inside.then(|| ((k[2] * self.size[1] + k[1]) * self.size[0] + k[0]) as usize)
    }

    /// The skin points nearest `p`, nearest first, at most 8; none beyond [`FOLLOW_FAR`]. The
    /// search widens ring by ring until the nearest found is surely the nearest.
    fn nearest(&self, skin: &[SkinPoint], p: V3) -> Vec<(f32, u32)> {
        let k = self.key(p);
        let mut near: Vec<(f32, u32)> = Vec::with_capacity(9);
        let rings = (FOLLOW_FAR / self.cell).ceil() as i32;
        for r in 0..=rings {
            // The shell of cells r away (in the max norm).
            for dz in -r..=r {
                for dy in -r..=r {
                    for dx in -r..=r {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                            continue;
                        }
                        let Some(c) = self.index([k[0] + dx, k[1] + dy, k[2] + dz]) else { continue };
                        for &i in &self.points[self.starts[c] as usize..self.starts[c + 1] as usize] {
                            let d = (skin[i as usize].position - p).length();
                            if near.len() == 8 && d >= near[7].0 {
                                continue;
                            }
                            let at = near.partition_point(|n| n.0 <= d);
                            near.insert(at, (d, i));
                            near.truncate(8);
                        }
                    }
                }
            }
            // Everything within r cells of `p` has been seen: with the nearest (and what is within
            // a centimetre of it, which the blend takes) that close, done.
            if near.first().is_some_and(|n| n.0 + 0.01 <= r as f32 * self.cell) {
                break;
            }
        }
        near.retain(|n| n.0 <= FOLLOW_FAR);
        near
    }
}

/// Weight-space bins per axis when gathering similar surface (the similarity changes over about
/// 0.1 of weight, so 1/32 steps are fine).
const BINS: usize = 32;
/// The similarity's width (σ of the paper).
const SIGMA: f32 = 0.1;
/// Rounds of smoothing the centres get over the surface.
const CENTRE_SMOOTHING: usize = 16;

/// Each vertex's optimised centre of rotation: the average of the surface (triangle centres,
/// by area) weighted by how alike their bone weights are, bone pair by bone pair. Triangles are
/// gathered per bone pair into bins of their two weights, so a vertex visits bins, not triangles.
/// A vertex on one bone gets its own position (any centre moves it rigidly).
pub(crate) fn centres_of_rotation(positions: &[V3], weights: &[Vec<(u8, f32)>], triangles: &[[u32; 3]]) -> Vec<V3> {
    // Per bone pair (lower index first), per bin of (w_lower, w_upper): Σ area·w_j·w_k,
    // Σ area·w_j·w_k·centre and the bin's mean weights (by that same measure).
    #[derive(Clone, Copy, Default)]
    struct Bin {
        mass: f32,
        sum: V3,
        wa: f32,
        wb: f32,
    }
    let q = |x: f32| ((x * BINS as f32) as usize).min(BINS - 1);
    let mut pairs: HashMap<(u8, u8), Vec<Bin>> = HashMap::new();
    let mut w: Vec<(u8, f32)> = Vec::with_capacity(12);
    for t in triangles {
        let [pa, pb, pc] = t.map(|i| positions[i as usize]);
        let area = (pb - pa).cross(pc - pa).length() * 0.5;
        if area <= 0.0 {
            continue;
        }
        let centre = (pa + pb + pc) / 3.0;
        w.clear();
        for &i in t {
            for &(bone, x) in &weights[i as usize] {
                match w.iter_mut().find(|(b, _)| *b == bone) {
                    Some(e) => e.1 += x / 3.0,
                    None => w.push((bone, x / 3.0)),
                }
            }
        }
        for i in 0..w.len() {
            for j in i + 1..w.len() {
                let ((bi, wi), (bj, wj)) = if w[i].0 < w[j].0 { (w[i], w[j]) } else { (w[j], w[i]) };
                let bins = pairs.entry((bi, bj)).or_insert_with(|| vec![Bin::default(); BINS * BINS]);
                let bin = &mut bins[q(wi) * BINS + q(wj)];
                let m = area * wi * wj;
                bin.mass += m;
                bin.sum += centre * m;
                bin.wa += wi * m;
                bin.wb += wj * m;
            }
        }
    }
    let pairs: HashMap<(u8, u8), Vec<Bin>> = pairs
        .into_iter()
        .map(|(k, bins)| {
            let list = bins
                .into_iter()
                .filter(|b| b.mass > 0.0)
                .map(|b| Bin { wa: b.wa / b.mass, wb: b.wb / b.mass, ..b })
                .collect();
            (k, list)
        })
        .collect();
    let mut centres: Vec<V3> = positions
        .iter()
        .zip(weights)
        .map(|(&p, w)| {
            if w.len() < 2 {
                return p;
            }
            let (mut num, mut den) = (V3::ZERO, 0.0f32);
            for i in 0..w.len() {
                for j in i + 1..w.len() {
                    let ((bi, wi), (bj, wj)) = if w[i].0 < w[j].0 { (w[i], w[j]) } else { (w[j], w[i]) };
                    let Some(bins) = pairs.get(&(bi, bj)) else { continue };
                    for bin in bins {
                        let d = wi * bin.wb - wj * bin.wa;
                        let s = wi * wj * (-(d * d) / (SIGMA * SIGMA)).exp();
                        if s < 1e-6 {
                            continue;
                        }
                        num += bin.sum * s;
                        den += bin.mass * s;
                    }
                }
            }
            if den > 1e-12 { num / den } else { p }
        })
        .collect();
    smooth_centres(positions, weights, triangles, &mut centres);
    centres
}

/// The surface welded across seams (vertices at the same place are one): each vertex's welded
/// index, and per welded vertex its neighbours along `triangles` (where `keep` holds for both).
fn welded_neighbours(
    positions: &[V3],
    triangles: &[[u32; 3]],
    keep: impl Fn(usize) -> bool,
) -> (Vec<u32>, Vec<Vec<u32>>) {
    let mut welded: HashMap<[i64; 3], u32> = HashMap::new();
    let id: Vec<u32> = positions
        .iter()
        .map(|&p| {
            let next = welded.len() as u32;
            *welded.entry(weld_key(p.to_array())).or_insert(next)
        })
        .collect();
    let mut neighbours: Vec<Vec<u32>> = vec![Vec::new(); welded.len()];
    for t in triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if !keep(a as usize) || !keep(b as usize) {
                continue;
            }
            let (a, b) = (id[a as usize], id[b as usize]);
            if a != b && !neighbours[a as usize].contains(&b) {
                neighbours[a as usize].push(b);
                neighbours[b as usize].push(a);
            }
        }
    }
    (id, neighbours)
}

/// Where three bones meet, which bone pairs dominate the similarity changes from vertex to
/// vertex and the centre can jump (from the waist to the hip, say), folding the skin when the
/// joint bends far. Smoothing the centres of shared vertices over the surface (welded across UV
/// seams) takes the jumps out.
fn smooth_centres(positions: &[V3], weights: &[Vec<(u8, f32)>], triangles: &[[u32; 3]], centres: &mut [V3]) {
    let (id, neighbours) = welded_neighbours(positions, triangles, |i| weights[i].len() > 1);
    let mut centre = vec![V3::ZERO; neighbours.len()];
    for (i, c) in centres.iter().enumerate() {
        centre[id[i] as usize] = *c;
    }
    let m = neighbours.len();
    for _ in 0..CENTRE_SMOOTHING {
        let next: Vec<V3> = (0..m)
            .map(|w| {
                let ns = &neighbours[w];
                if ns.is_empty() {
                    return centre[w];
                }
                let avg = ns.iter().fold(V3::ZERO, |acc, &o| acc + centre[o as usize]) / ns.len() as f32;
                centre[w] * 0.5 + avg * 0.5
            })
            .collect();
        centre = next;
    }
    for (i, w) in weights.iter().enumerate() {
        if w.len() > 1 {
            centres[i] = centre[id[i] as usize];
        }
    }
}

/// How one joint's skin fares across the poses measured.
#[derive(Clone, Debug, PartialEq)]
pub struct JointMeasure {
    /// `shoulder`, `elbow`, `wrist`, `hip`, `knee`, `ankle`, `waist` or `neck`.
    pub joint: String,
    /// Triangles in the joint's region (near it, both sides together).
    pub triangles: usize,
    /// Mean and 95th percentile of |stretched edge length / rest length − 1| over the region's
    /// edges (a millimetre or longer) and the poses.
    pub strain_mean: f32,
    pub strain_p95: f32,
    /// Mean |volume / rest volume − 1| of the region (the cone from the joint to the region's
    /// triangles), over the poses.
    pub volume_loss: f32,
    /// Share of the region's triangles that fold over (normal turned more than 90° from where
    /// its strongest bone carries it) or shrink below a quarter of their area, over the poses.
    pub collapsed: f32,
}

/// [`measure`]'s result.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub joints: Vec<JointMeasure>,
    /// Mean |volume / rest volume − 1| of the whole mesh over the poses.
    pub volume_change: f32,
}

/// The joints measured: (name, bone whose joint it is, radius of its region in metres).
const JOINTS: [(&str, &str, f32); 8] = [
    ("shoulder", "upper_arm", 0.12),
    ("elbow", "forearm", 0.08),
    ("wrist", "hand", 0.06),
    ("hip", "thigh", 0.14),
    ("knee", "shin", 0.09),
    ("ankle", "foot", 0.07),
    ("waist", "spine", 0.12),
    ("neck", "neck", 0.08),
];

/// Deformation of `baked` across the [`RANGE`] poses (the rest pose is the reference).
/// Only triangles whose vertices all pass `keep` count (e.g. `|_| true`, or the skin only); cloth
/// never does (it is simulated, not skinned).
pub fn measure(baked: &Baked, how: Skinning, keep: impl Fn(usize) -> bool) -> Measure {
    let poses: Vec<Pose> = (1..RANGE.len()).map(|i| range_of_motion(&baked.skeleton, i)).collect();
    measure_poses(baked, &poses, how, keep)
}

pub fn measure_poses(baked: &Baked, poses: &[Pose], how: Skinning, keep: impl Fn(usize) -> bool) -> Measure {
    let skeleton = &baked.skeleton;
    let rest: Vec<V3> = baked.vertices.iter().map(|v| V3::from(v.position)).collect();
    let tris: Vec<[usize; 3]> = baked
        .indices
        .chunks(3)
        .map(|t| [t[0] as usize, t[1] as usize, t[2] as usize])
        .filter(|t| t.iter().all(|&i| keep(i) && baked.vertices[i].material & crate::cloth::CLOTH == 0))
        .collect();
    // The joints' regions (sides apart): triangles whose centre is within the radius of the
    // joint, each in its relatively nearest joint's.
    let mut centres: Vec<(&'static str, usize, f32)> = Vec::new();
    for (joint, bone, radius) in JOINTS {
        for name in [bone.to_string(), format!("{bone}.l"), format!("{bone}.r")] {
            if let Some(b) = skeleton.find(&name) {
                centres.push((joint, b, radius));
            }
        }
    }
    let mut by_joint: HashMap<&'static str, Vec<(usize, usize)>> = HashMap::new(); // (triangle, bone)
    for (ti, t) in tris.iter().enumerate() {
        let c = (rest[t[0]] + rest[t[1]] + rest[t[2]]) / 3.0;
        let nearest = centres
            .iter()
            .map(|&(j, b, r)| (j, b, (c - skeleton.bones[b].at).length() / r))
            .filter(|x| x.2 < 1.0)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((j, b, _)) = nearest {
            by_joint.entry(j).or_default().push((ti, b));
        }
    }
    let total_volume = |p: &[V3]| tris.iter().map(|t| p[t[0]].dot(p[t[1]].cross(p[t[2]]))).sum::<f32>() / 6.0;
    let rest_volume = total_volume(&rest);
    let mut volume_change = 0.0;
    let mut per_joint: HashMap<&'static str, (Vec<f32>, f32, usize, usize)> = HashMap::new();
    for pose in poses {
        let posed = skin(baked, pose, how);
        let bones = bone_skinning(pose, baked);
        volume_change += (total_volume(&posed) / rest_volume - 1.0).abs();
        for (&joint, list) in &by_joint {
            let entry = per_joint.entry(joint).or_insert((Vec::new(), 0.0, 0, 0));
            // Volume per bone's region (left and right separately), about the bone's joint.
            let mut volumes: HashMap<usize, (f32, f32)> = HashMap::new();
            for &(ti, b) in list {
                let t = tris[ti];
                let c0 = skeleton.bones[b].at;
                let c1 = bones[b].apply(c0);
                let [a, bb, c] = t.map(|i| rest[i] - c0);
                let [pa, pb, pc] = t.map(|i| posed[i] - c1);
                let v = volumes.entry(b).or_insert((0.0, 0.0));
                v.0 += a.dot(bb.cross(c));
                v.1 += pa.dot(pb.cross(pc));
                for (u, w) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    // Edges under a millimetre (slivers along material edges) say nothing.
                    let l0 = (rest[u] - rest[w]).length();
                    if l0 > 1e-3 {
                        entry.0.push(((posed[u] - posed[w]).length() / l0 - 1.0).abs());
                    }
                }
                let n0 = (rest[t[1]] - rest[t[0]]).cross(rest[t[2]] - rest[t[0]]);
                let n1 = (posed[t[1]] - posed[t[0]]).cross(posed[t[2]] - posed[t[0]]);
                // Carried by the strongest bone of its first corner.
                let v = &baked.vertices[t[0]];
                let strongest = (0..4).max_by_key(|&s| v.weights[s]).map_or(b, |s| v.joints[s] as usize);
                let carried = bones.get(strongest).unwrap_or(&bones[b]).rotation.rotate(n0);
                if n1.dot(carried) < 0.0 || n1.length() < 0.25 * n0.length() {
                    entry.2 += 1;
                }
                entry.3 += 1;
            }
            // One side then the other, as `centres` has them: the same sum every time.
            for (_, b, _) in centres.iter().filter(|c| c.0 == joint) {
                if let Some((v0, v1)) = volumes.get(b)
                    && v0.abs() > 1e-9
                {
                    entry.1 += (v1 / v0 - 1.0).abs() / volumes.len() as f32;
                }
            }
        }
    }
    let n = poses.len().max(1) as f32;
    let mut joints: Vec<JointMeasure> = per_joint
        .into_iter()
        .map(|(joint, (mut strain, volume, collapsed, count))| {
            strain.sort_by(f32::total_cmp);
            let mean = strain.iter().sum::<f32>() / strain.len().max(1) as f32;
            let p95 = strain.get(strain.len() * 95 / 100).copied().unwrap_or(0.0);
            JointMeasure {
                joint: joint.to_string(),
                triangles: by_joint[joint].len(),
                strain_mean: mean,
                strain_p95: p95,
                volume_loss: volume / n,
                collapsed: collapsed as f32 / count.max(1) as f32,
            }
        })
        .collect();
    joints.sort_by(|a, b| a.joint.cmp(&b.joint));
    Measure { joints, volume_change: volume_change / n }
}

/// Skin showing through clothes: of the imported meshes' visible vertices (hair cards and cloth aside) lying under a part's
/// surface in the rest pose (within 2 cm below it), the share that ends up outside it, per pose
/// of `poses`.
pub fn poke_through(baked: &Baked, poses: &[Pose], how: Skinning) -> Vec<f32> {
    let parts = baked.report.part_vertices;
    if parts == 0 || parts >= baked.vertices.len() {
        return vec![0.0; poses.len()];
    }
    let mut used = vec![false; baked.vertices.len()];
    baked.indices.iter().for_each(|&i| used[i as usize] = true);
    // Area-weighted normals of the parts' surface.
    let mut normals = vec![V3::ZERO; parts];
    let tri_normals = |p: &[V3], normals: &mut Vec<V3>| {
        normals.iter_mut().for_each(|n| *n = V3::ZERO);
        for t in baked.indices.as_chunks::<3>().0 {
            if t.iter().all(|&i| (i as usize) < parts) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| p[i as usize]);
                let n = (b - a).cross(c - a);
                for &i in t {
                    normals[i as usize] += n;
                }
            }
        }
    };
    let cell = 0.02;
    let key = |p: V3| [p.x, p.y, p.z].map(|c| (c / cell).floor() as i32);
    let find = |grid: &HashMap<[i32; 3], Vec<u32>>, p: &[V3], q: V3| -> Option<usize> {
        let k = key(q);
        let mut best: Option<(f32, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                        let d = (p[i as usize] - q).length();
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, i as usize));
                        }
                    }
                }
            }
        }
        best.filter(|b| b.0 < cell).map(|b| b.1)
    };
    let grid_of = |p: &[V3]| {
        let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (i, &q) in p.iter().enumerate().take(parts) {
            grid.entry(key(q)).or_default().push(i as u32);
        }
        grid
    };
    let rest: Vec<V3> = baked.vertices.iter().map(|v| V3::from(v.position)).collect();
    tri_normals(&rest, &mut normals);
    let grid = grid_of(&rest);
    let under: Vec<usize> = (parts..rest.len())
        .filter(|&m| used[m] && baked.vertices[m].material & (crate::hair::HAIR | crate::cloth::CLOTH) == 0)
        .filter(|&m| find(&grid, &rest, rest[m]).is_some_and(|g| (rest[m] - rest[g]).dot(normals[g].normalize()) < 0.0))
        .collect();
    poses
        .iter()
        .map(|pose| {
            let posed = skin(baked, pose, how);
            tri_normals(&posed, &mut normals);
            let grid = grid_of(&posed);
            let out = under
                .iter()
                .filter(|&&m| {
                    find(&grid, &posed, posed[m])
                        .is_some_and(|g| (posed[m] - posed[g]).dot(normals[g].normalize()) > 0.002)
                })
                .count();
            out as f32 / under.len().max(1) as f32
        })
        .collect()
}
