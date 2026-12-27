//! Automatic UV charts for baked surfaces (SDF meshes and painted mesh areas have none of their
//! own), so detail can be baked into the model's texture atlas.
//!
//! 1. **Charts by normal clustering**: triangles are grown into connected charts from seeds,
//!    best-aligned neighbours first, while every triangle's normal stays within a cone
//!    ([`CONE_DEGREES`]) of the chart's mean normal. Connectivity is by vertex index, so charts
//!    never cross a material boundary (baking splits vertices there).
//! 2. **Planar projection** onto the plane of the chart's mean normal: with every normal inside
//!    the cone, no triangle flips and stretch is at most `1 / cos(cone)` along one direction,
//!    none along the other. Each chart's `u` axis is the model's up projected onto its plane, so
//!    tangents run "up the body" (hair strands and the like keep their highlight direction).
//!    A chart that would still overlap itself (a surface curling over itself within the cone) is
//!    split in two until none does.
//! 3. Each chart is a rectangle of texels at `texel` metres each, ready for an atlas
//!    ([`crate::texture::AtlasPlan`]); vertices on chart borders are split, one per chart.

use std::collections::{BinaryHeap, HashMap};

use crate::math::V3;

/// Widest angle between a triangle's normal and its chart's mean normal.
pub const CONE_DEGREES: f32 = 42.0;

/// One chart: its triangles, projection and size in texels.
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    /// Indices into the triangles given to [`unwrap`].
    pub triangles: Vec<usize>,
    /// Mean normal, and the projection axes (unit; `u × v = normal`).
    pub normal: V3,
    pub u: V3,
    pub v: V3,
    /// Size in texels (without atlas padding).
    pub size: [u32; 2],
}

impl Chart {
    /// The tangent a vertex of normal `n` has in it: its `u` laid square to the normal, unit.
    pub fn tangent(&self, n: V3) -> V3 {
        let t = (self.u - n * self.u.dot(n)).normalize();
        if t == V3::ZERO { n.cross(V3::X).normalize() } else { t }
    }

    /// Direction `v` at `bary` of a triangle whose corners have `normals`, as its normal map holds
    /// it: in the frame the renderer rebuilds there, the corners' normals and tangents interpolated
    /// (not made unit or square again), the bitangent their cross product (w = 1). What the renderer
    /// multiplies by, this divides by.
    pub fn local(&self, normals: [V3; 3], bary: [f32; 3], v: V3) -> V3 {
        let across = |of: [V3; 3]| of.into_iter().zip(bary).fold(V3::ZERO, |sum, (d, b)| sum + d * b);
        let (n, t) = (across(normals), across(normals.map(|n| self.tangent(n))));
        let b = n.cross(t);
        let volume = t.dot(b.cross(n));
        if volume.abs() < 1e-9 {
            return V3::Z;
        }
        V3::new(v.dot(b.cross(n)), v.dot(n.cross(t)), v.dot(t.cross(b))) * (1.0 / volume)
    }
}

/// The result: charts, the split vertices (original vertex, chart, texel position within the
/// chart) and the triangles re-indexed onto them (same order as given).
#[derive(Clone, Debug, PartialEq)]
pub struct Unwrap {
    pub charts: Vec<Chart>,
    pub vertices: Vec<ChartVertex>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartVertex {
    /// The vertex it was split from.
    pub source: u32,
    pub chart: u32,
    /// Texel coordinates within the chart (0..size).
    pub uv: [f32; 2],
}

/// Unwrap `triangles` (indices into `positions`) at `texel` metres per texel.
pub fn unwrap(positions: &[V3], triangles: &[[u32; 3]], texel: f32) -> Unwrap {
    let normals: Vec<V3> = triangles.iter().map(|t| face(positions, *t).0).collect();
    let areas: Vec<f32> = triangles.iter().map(|t| face(positions, *t).1).collect();
    let neighbours = adjacency(triangles);
    let cos_cone = CONE_DEGREES.to_radians().cos();

    let mut chart_of = vec![u32::MAX; triangles.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for seed in 0..triangles.len() {
        if chart_of[seed] != u32::MAX {
            continue;
        }
        let id = groups.len() as u32;
        let mut members = vec![seed];
        chart_of[seed] = id;
        let mut sum = normals[seed] * areas[seed].max(1e-12);
        let mut axis = normals[seed];
        let mut heap = BinaryHeap::new();
        let push = |heap: &mut BinaryHeap<(u32, std::cmp::Reverse<usize>)>, t: usize, axis: V3| {
            // Larger alignment first; ties by index (deterministic).
            let key = ((normals[t].dot(axis) + 1.0) * 1.0e6) as u32;
            heap.push((key, std::cmp::Reverse(t)));
        };
        for &n in &neighbours[seed] {
            push(&mut heap, n, axis);
        }
        while let Some((_, std::cmp::Reverse(t))) = heap.pop() {
            if chart_of[t] != u32::MAX {
                continue;
            }
            // The cone must still hold for every member once this one joins.
            let next_sum = sum + normals[t] * areas[t].max(1e-12);
            let next_axis = next_sum.normalize();
            if normals[t].dot(next_axis) < cos_cone || members.iter().any(|&m| normals[m].dot(next_axis) < cos_cone) {
                continue;
            }
            chart_of[t] = id;
            members.push(t);
            sum = next_sum;
            axis = next_axis;
            for &n in &neighbours[t] {
                if chart_of[n] == u32::MAX {
                    push(&mut heap, n, axis);
                }
            }
        }
        groups.push(members);
    }

    // Project, splitting any chart that overlaps itself.
    let mut charts = Vec::new();
    let mut pending = groups;
    while let Some(members) = pending.pop() {
        let chart = project(positions, triangles, &normals, &areas, members, texel);
        if chart.triangles.len() > 1 && overlaps(positions, triangles, &chart, texel) {
            let (a, b) = split(positions, triangles, &chart);
            pending.push(a);
            pending.push(b);
        } else {
            charts.push(chart);
        }
    }
    // Biggest first (deterministic order for packing and baking).
    charts.sort_by(|a, b| (b.size[0] * b.size[1]).cmp(&(a.size[0] * a.size[1])).then(a.triangles.cmp(&b.triangles)));

    let mut vertices = Vec::new();
    let mut index: HashMap<(u32, u32), u32> = HashMap::new();
    let mut out = vec![[0u32; 3]; triangles.len()];
    for (c, chart) in charts.iter().enumerate() {
        let origin = chart_origin(positions, triangles, chart, texel);
        for &t in &chart.triangles {
            for k in 0..3 {
                let source = triangles[t][k];
                let i = *index.entry((source, c as u32)).or_insert_with(|| {
                    let p = positions[source as usize];
                    vertices.push(ChartVertex {
                        source,
                        chart: c as u32,
                        uv: [p.dot(chart.u) / texel - origin[0], p.dot(chart.v) / texel - origin[1]],
                    });
                    (vertices.len() - 1) as u32
                });
                out[t][k] = i;
            }
        }
    }
    Unwrap { charts, vertices, triangles: out }
}

/// Unit normal and area of a triangle (zero normal when degenerate).
fn face(positions: &[V3], [a, b, c]: [u32; 3]) -> (V3, f32) {
    let [a, b, c] = [a, b, c].map(|i| positions[i as usize]);
    let n = (b - a).cross(c - a);
    (n.normalize(), n.length() * 0.5)
}

fn adjacency(triangles: &[[u32; 3]]) -> Vec<Vec<usize>> {
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (t, tri) in triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (tri[k], tri[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(t);
        }
    }
    let mut out = vec![Vec::new(); triangles.len()];
    for (t, tri) in triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (tri[k], tri[(k + 1) % 3]);
            for &n in &edges[&(a.min(b), a.max(b))] {
                if n != t && !out[t].contains(&n) {
                    out[t].push(n);
                }
            }
        }
    }
    out
}

fn project(
    positions: &[V3],
    triangles: &[[u32; 3]],
    normals: &[V3],
    areas: &[f32],
    mut members: Vec<usize>,
    texel: f32,
) -> Chart {
    members.sort_unstable();
    let mut sum = V3::ZERO;
    for &t in &members {
        sum += normals[t] * areas[t].max(1e-12);
    }
    let normal = match sum.normalize() {
        n if n == V3::ZERO => normals[members[0]],
        n => n,
    };
    let normal = if normal == V3::ZERO { V3::Z } else { normal };
    let up = if normal.dot(V3::Y).abs() < 0.95 { V3::Y } else { V3::Z };
    let u = (up - normal * up.dot(normal)).normalize();
    let v = normal.cross(u);
    let mut chart = Chart { triangles: members, normal, u, v, size: [1, 1] };
    let (lo, hi) = extent(positions, triangles, &chart);
    chart.size = [0, 1].map(|k| (((hi[k] - lo[k]) / texel).ceil() as u32 + 2).max(2));
    chart
}

/// The chart's projected bounds, in metres.
fn extent(positions: &[V3], triangles: &[[u32; 3]], chart: &Chart) -> ([f32; 2], [f32; 2]) {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for &t in &chart.triangles {
        for &i in &triangles[t] {
            let p = positions[i as usize];
            let q = [p.dot(chart.u), p.dot(chart.v)];
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
    }
    (lo, hi)
}

/// Texel coordinate of the chart's corner: one texel of margin inside its rectangle.
fn chart_origin(positions: &[V3], triangles: &[[u32; 3]], chart: &Chart, texel: f32) -> [f32; 2] {
    let (lo, _) = extent(positions, triangles, chart);
    [lo[0] / texel - 1.0, lo[1] / texel - 1.0]
}

/// Whether the chart's projection flips a triangle or covers a texel centre twice.
fn overlaps(positions: &[V3], triangles: &[[u32; 3]], chart: &Chart, texel: f32) -> bool {
    let origin = chart_origin(positions, triangles, chart, texel);
    let [w, h] = chart.size;
    let mut count = vec![0u8; (w * h) as usize];
    for &t in &chart.triangles {
        let uv = triangles[t].map(|i| {
            let p = positions[i as usize];
            [p.dot(chart.u) / texel - origin[0], p.dot(chart.v) / texel - origin[1]]
        });
        let area = (uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1]);
        if area < 0.0 {
            return true;
        }
        let mut hit = false;
        cover(uv, w, h, |x, y| {
            let c = &mut count[(y * w + x) as usize];
            *c = c.saturating_add(1);
            hit |= *c > 1;
        });
        if hit {
            return true;
        }
    }
    false
}

/// Texel centres strictly inside a (counter-clockwise, in texel units) triangle; centres on a
/// shared edge go to one side only (top-left rule), so neighbours never both claim one.
pub fn cover(uv: [[f32; 2]; 3], width: u32, height: u32, mut texel: impl FnMut(u32, u32)) {
    let lo = [0, 1].map(|k| uv.iter().map(|p| p[k]).fold(f32::MAX, f32::min).floor().max(0.0) as u32);
    let hi = [0, 1].map(|k| uv.iter().map(|p| p[k]).fold(f32::MIN, f32::max).ceil().max(0.0) as u32);
    let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let area = edge(uv[0], uv[1], uv[2]);
    if area.abs() < 1e-12 {
        return;
    }
    let s = area.signum();
    for y in lo[1]..hi[1].min(height) {
        for x in lo[0]..hi[0].min(width) {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let inside = (0..3).all(|k| {
                let (a, b) = (uv[k], uv[(k + 1) % 3]);
                let e = edge(a, b, p) * s;
                // Top-left rule on the edge direction, so a centre on an edge counts once.
                e > 0.0 || (e == 0.0 && ((b[1] - a[1]) * s > 0.0 || ((b[1] - a[1]) == 0.0 && (b[0] - a[0]) * s < 0.0)))
            });
            if inside {
                texel(x, y);
            }
        }
    }
}

/// Split a chart across its longer projected extent, at the median triangle.
fn split(positions: &[V3], triangles: &[[u32; 3]], chart: &Chart) -> (Vec<usize>, Vec<usize>) {
    let (lo, hi) = extent(positions, triangles, chart);
    let axis = if hi[0] - lo[0] >= hi[1] - lo[1] { chart.u } else { chart.v };
    let mut keyed: Vec<(f32, usize)> = chart
        .triangles
        .iter()
        .map(|&t| {
            let c = triangles[t].iter().fold(V3::ZERO, |s, &i| s + positions[i as usize]) / 3.0;
            (c.dot(axis), t)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let half = keyed.len() / 2;
    (keyed[..half].iter().map(|k| k.1).collect(), keyed[half..].iter().map(|k| k.1).collect())
}
