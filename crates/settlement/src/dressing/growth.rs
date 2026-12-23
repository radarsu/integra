//! Growth: ivy climbing a wall's face (space colonisation over the face, from roots at its
//! foot towards attractors scattered over the patch it will cover, so stems branch and thin
//! out as they climb) and moss in low cushions over a roof's slopes or along a wall's foot,
//! gathered building by building into one soft detail mesh per kind, at three levels: every leaf
//! near, fewer and larger ones further, stems only near.

use std::f32::consts::PI;

use integra_kernel::Random;
use integra_math::vec::{UP, add, cross, normalize_or, normalize_or_zero, perpendicular, scale, sub};

use super::{Growth, GrowthKind, Spot, columns};
use crate::draw::{MeshVertex, SMOOTH};
use crate::dress::{Dresser, Lods, Mesh, Placement};

/// The distances, metres, up to which growth's near and mid levels are drawn.
pub(crate) const UNTIL: [f32; 2] = [14.0, 45.0];

/// One leaf (or cushion of moss): where it is, which way it faces and which way its tip
/// points, how big it is, its material.
#[derive(Clone, Copy)]
struct Leaf {
    at: [f32; 3],
    normal: [f32; 3],
    tip: [f32; 3],
    size: f32,
    material: u16,
    ground: f32,
}

/// A stem's stretch: its ends and width.
#[derive(Clone, Copy)]
struct Stem {
    a: [f32; 3],
    b: [f32; 3],
    out: [f32; 3],
    width: f32,
    material: u16,
    ground: f32,
}

/// The growth of one building, gathered patch by patch.
#[derive(Default)]
pub(crate) struct Patches {
    leaves: Vec<Leaf>,
    stems: Vec<Stem>,
}

impl Patches {
    /// Ivy up face `spot` (a wall's face: its foot's middle, the way out, its run and height).
    pub(crate) fn ivy(&mut self, g: &Growth, leaf: u16, stem: u16, spot: &Spot, rng: &mut Random, ground: f32) {
        let frame = Placement { at: spot.at, yaw: spot.yaw, scale: 1.0 };
        let (along, out) = (frame.dir([1.0, 0.0, 0.0]), frame.dir([0.0, 0.0, 1.0]));
        let mean = (g.width[0] + g.width[1]) * 0.5;
        let patches = ((spot.run * g.cover / mean).round() as usize).max(usize::from(rng.next_f32() < g.cover));
        for _ in 0..patches {
            let w = rng.range(g.width[0], g.width[1]).min(spot.run);
            let h = rng.range(g.height[0], g.height[1]).min(spot.height.max(0.5));
            let sc = rng.range(-spot.run * 0.5 + w * 0.5, (spot.run * 0.5 - w * 0.5).max(-spot.run * 0.5 + w * 0.5 + 1e-3));
            let nodes = colonise(rng, sc, w, h, g.density);
            let face = |s: f32, v: f32, lift: f32| add(add(frame.point([0.0; 3]), add(scale(along, s), [0.0, v, 0.0])), scale(out, lift));
            for (k, n) in nodes.iter().enumerate() {
                let Some(parent) = n.parent else { continue };
                let p = &nodes[parent];
                let thin = 1.0 - (n.v / h).clamp(0.0, 1.0) * 0.6;
                self.stems.push(Stem {
                    a: face(p.s, p.v, 0.012),
                    b: face(n.s, n.v, 0.012),
                    out,
                    width: 0.018 * thin + 0.006,
                    material: stem,
                    ground,
                });
                let leaves = 1 + usize::from(k % 2 == 0);
                for _ in 0..leaves {
                    let lift = rng.range(0.02, 0.07);
                    let at = face(n.s + rng.range(-0.06, 0.06), n.v + rng.range(-0.05, 0.05), lift);
                    let tilt = normalize_or(
                        add(add(out, [0.0, rng.range(0.15, 0.5), 0.0]), scale(along, rng.range(-0.3, 0.3))),
                        UP,
                    );
                    let a = rng.range(-PI, PI);
                    let tip = normalize_or_zero(add(scale(along, a.cos()), [0.0, a.sin().abs() * -0.6 - 0.2, 0.0]));
                    self.leaves.push(Leaf { at, normal: tilt, tip, size: rng.range(g.size[0], g.size[1]), material: leaf, ground });
                }
            }
        }
    }

    /// Moss over the roof about `spot` (a point on its roof piece's top), over the run that
    /// piece is a bay of (a corridor's roof, bay after bay: `Piece::joined`) as over one piece.
    pub(crate) fn moss_roof(&mut self, d: &Dresser, g: &Growth, leaf: u16, spot: &Spot, rng: &mut Random, ground: f32) {
        if rng.next_f32() >= g.cover {
            return;
        }
        let r = rng.range(g.width[0], g.width[1]) * 0.5;
        let n = ((PI * r * r * g.density).round() as usize).clamp(1, 120);
        let run = d.town.run_of(spot.piece);
        let top = |x: f32, z: f32| -> Option<f32> {
            columns(d, x, z, spot.at[1] - 3.0, spot.at[1] + 3.0).into_iter().find(|&(p, _, _)| run.contains(&p)).map(|(_, _, hi)| hi)
        };
        for _ in 0..n {
            let (a, t) = (rng.range(-PI, PI), rng.next_f32().sqrt() * r);
            let (x, z) = (spot.at[0] + a.cos() * t, spot.at[2] + a.sin() * t);
            let (Some(y), Some(yx), Some(yz)) = (top(x, z), top(x + 0.1, z), top(x, z + 0.1)) else { continue };
            let normal = normalize_or(cross([0.0, yz - y, 0.1], [0.1, yx - y, 0.0]), UP);
            let size = rng.range(g.size[0], g.size[1]);
            self.leaves.push(Leaf { at: [x, y + 0.01, z], normal, tip: [0.0; 3], size, material: leaf, ground });
        }
    }

    /// Moss in cushions along the ground at a wall's foot, `run` metres along it, in `frame`
    /// (its foot, facing out of the wall).
    pub(crate) fn moss_ground(&mut self, g: &Growth, leaf: u16, frame: Placement, run: f32, rng: &mut Random, ground: f32) {
        if rng.next_f32() >= g.cover {
            return;
        }
        let w = rng.range(g.width[0], g.width[1]).min(run.max(0.3));
        let n = ((w * 0.6 * g.density).round() as usize).clamp(1, 60);
        for _ in 0..n {
            let p = frame.point([rng.range(-w * 0.5, w * 0.5), 0.01, rng.range(-0.1, 0.5) * rng.next_f32()]);
            let size = rng.range(g.size[0], g.size[1]);
            self.leaves.push(Leaf { at: p, normal: [0.0, 1.0, 0.0], tip: [0.0; 3], size, material: leaf, ground });
        }
    }

    /// Its three levels, if it grew anything.
    pub(crate) fn mesh(&self, kind: GrowthKind) -> Option<Lods> {
        if self.leaves.is_empty() && self.stems.is_empty() {
            return None;
        }
        let cushion = kind == GrowthKind::Moss;
        let levels = [0usize, 1, 2].map(|level| {
            let mut m = Mesh::default();
            let (every, grow) = [(1, 1.0), (2, 1.4), (4, 2.0)][level];
            for (k, l) in self.leaves.iter().enumerate() {
                if k % every != 0 {
                    continue;
                }
                let l = Leaf { size: l.size * grow, ..*l };
                if cushion { lump(&mut m, &l, if level == 0 { 6 } else { 4 }) } else { leaf(&mut m, &l) }
            }
            if level == 0 {
                for s in &self.stems {
                    stem(&mut m, s);
                }
            }
            m
        });
        Some(Lods(levels))
    }
}

fn vertex(position: [f32; 3], normal: [f32; 3], material: u16, ground: f32) -> MeshVertex {
    MeshVertex { position, normal, color: [1.0; 3], material, u: 0.0, rise: 0.0, height: SMOOTH, ends: [SMOOTH; 2], along_level: false, seed: 0, ground, indoors: false }
}

/// A leaf: a diamond across its tip's direction, facing out.
fn leaf(m: &mut Mesh, l: &Leaf) {
    let tip = l.tip;
    let side = normalize_or_zero(cross(l.normal, tip));
    let base = m.vertices.len() as u32;
    let s = l.size;
    for p in [scale(tip, -s * 0.35), scale(side, s * 0.3), scale(tip, s * 0.65), scale(side, -s * 0.3)] {
        m.vertices.push(vertex(add(l.at, p), l.normal, l.material, l.ground));
    }
    // Wound to face along its normal (the side towards `side × tip`).
    m.indices.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
}

/// A cushion of moss: a low fan of `sides` round its centre, raised over the surface it lies on.
fn lump(m: &mut Mesh, l: &Leaf, sides: u32) {
    let n = l.normal;
    let t = perpendicular(n);
    let b = cross(n, t);
    let base = m.vertices.len() as u32;
    m.vertices.push(vertex(add(l.at, scale(n, l.size * 0.35)), n, l.material, l.ground));
    for k in 0..sides {
        let a = k as f32 / sides as f32 * 2.0 * PI;
        let r = l.size * (0.8 + 0.2 * ((k * 7919) % 5) as f32 / 4.0);
        let d = add(scale(t, a.cos() * r), scale(b, a.sin() * r));
        m.vertices.push(vertex(
            add(l.at, d),
            normalize_or(add(n, scale(d, 1.5 / l.size.max(1e-3))), UP),
            l.material,
            l.ground,
        ));
    }
    for k in 0..sides {
        let (i, j) = (base + 1 + k, base + 1 + (k + 1) % sides);
        m.indices.extend([base, i, j]);
    }
}

/// A stem's stretch: a flat strip lying on the face.
fn stem(m: &mut Mesh, s: &Stem) {
    let dir = normalize_or_zero(sub(s.b, s.a));
    let side = scale(normalize_or_zero(cross(s.out, dir)), s.width * 0.5);
    let base = m.vertices.len() as u32;
    for p in [add(s.a, side), add(s.b, side), add(s.b, scale(side, -1.0)), add(s.a, scale(side, -1.0))] {
        m.vertices.push(vertex(p, s.out, s.material, s.ground));
    }
    m.indices.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
}

/// A node of a colonised ivy: where it is on the face (metres along and up) and the node it
/// grew from.
struct Node {
    s: f32,
    v: f32,
    parent: Option<usize>,
}

/// How far an attractor pulls a node, how near a node takes it, and how far each step grows,
/// metres.
const INFLUENCE: f32 = 0.6;
const KILL: f32 = 0.16;
const STEP: f32 = 0.14;
/// At most this many growth steps, and nodes in one patch.
const STEPS: usize = 70;
const MOST: usize = 260;

/// Space colonisation over a patch `w` wide centred at `sc`, `h` high: the nodes of its stems.
fn colonise(rng: &mut Random, sc: f32, w: f32, h: f32, density: f32) -> Vec<Node> {
    let count = ((w * h * density * 0.35) as usize).clamp(8, 180);
    // Attractors fill a patch that narrows as it climbs.
    let mut attractors: Vec<[f32; 2]> = (0..count)
        .map(|_| {
            let v = h * rng.next_f32().powf(0.8);
            let narrow = 1.0 - 0.55 * v / h;
            [sc + rng.range(-0.5, 0.5) * w * narrow, v]
        })
        .collect();
    let mut nodes: Vec<Node> = Vec::new();
    for _ in 0..(1 + rng.below(2)) {
        nodes.push(Node { s: sc + rng.range(-0.15, 0.15) * w, v: 0.0, parent: None });
    }
    // The nodes by cell of a grid INFLUENCE wide over the patch, for the nearest node.
    let (cols, rows) = ((w / INFLUENCE).ceil() as usize + 3, (h / INFLUENCE).ceil() as usize + 3);
    let cell = |s: f32, v: f32| {
        let i = (((s - sc + w * 0.5) / INFLUENCE).floor() as isize + 1).clamp(0, cols as isize - 1) as usize;
        let j = ((v / INFLUENCE).floor() as isize + 1).clamp(0, rows as isize - 1) as usize;
        (i, j)
    };
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); cols * rows];
    for (k, n) in nodes.iter().enumerate() {
        let (i, j) = cell(n.s, n.v);
        grid[j * cols + i].push(k);
    }
    for _ in 0..STEPS {
        if nodes.len() >= MOST || attractors.is_empty() {
            break;
        }
        let mut pull: Vec<[f32; 3]> = vec![[0.0; 3]; nodes.len()];
        for a in &attractors {
            let (i, j) = cell(a[0], a[1]);
            let mut best: Option<(f32, usize)> = None;
            for jj in j.saturating_sub(1)..(j + 2).min(rows) {
                for ii in i.saturating_sub(1)..(i + 2).min(cols) {
                    for &k in &grid[jj * cols + ii] {
                        let d = ((nodes[k].s - a[0]).powi(2) + (nodes[k].v - a[1]).powi(2)).sqrt();
                        if d < INFLUENCE && best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, k));
                        }
                    }
                }
            }
            if let Some((d, k)) = best {
                let d = d.max(1e-4);
                pull[k][0] += (a[0] - nodes[k].s) / d;
                pull[k][1] += (a[1] - nodes[k].v) / d;
                pull[k][2] += 1.0;
            }
        }
        let mut grew = false;
        for k in 0..pull.len() {
            if pull[k][2] == 0.0 || nodes.len() >= MOST {
                continue;
            }
            // Pulled towards its attractors, and a little up (it climbs).
            let (ds, dv) = (pull[k][0] / pull[k][2], pull[k][1] / pull[k][2] + 0.35);
            let l = (ds * ds + dv * dv).sqrt().max(1e-4);
            let (s, v) = (nodes[k].s + ds / l * STEP, (nodes[k].v + dv / l * STEP).max(0.0));
            let at = nodes.len();
            nodes.push(Node { s, v, parent: Some(k) });
            let (i, j) = cell(s, v);
            grid[j * cols + i].push(at);
            grew = true;
        }
        if !grew {
            break;
        }
        attractors.retain(|a| {
            let (i, j) = cell(a[0], a[1]);
            !(j.saturating_sub(1)..(j + 2).min(rows)).any(|jj| {
                (i.saturating_sub(1)..(i + 2).min(cols))
                    .any(|ii| grid[jj * cols + ii].iter().any(|&k| ((nodes[k].s - a[0]).powi(2) + (nodes[k].v - a[1]).powi(2)).sqrt() < KILL))
            })
        });
    }
    nodes
}
