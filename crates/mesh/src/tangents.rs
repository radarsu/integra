//! The tangent frame a normal map is read in: the one it was baked in, or its relief leans the
//! wrong way.
//!
//! A tangent-space normal map means nothing by itself: its texels are directions in a frame the
//! baker made at every point of the low mesh, and only a renderer making the very same frame gets
//! the high mesh's normals back. The industry's one frame is MikkTSpace's (Mikkelsen 2008: what
//! Blender, Substance and xNormal bake in and glTF asks for), so [`tangents`] makes that one:
//!
//! - **The convention is glTF's.** Coordinates run down the image (`v` = 0 is its top), a normal
//!   map's green up it. The tangent points along +u; the bitangent, `w · normal × tangent`, *up
//!   the image*, along -v. Where the mapping mirrors the image, `w` says so.
//! - **A corner's tangent is its smooth group's**: the triangles round a point joined by shared
//!   edges and mapped the same way round, each one's direction laid in the plane of the vertex's
//!   normal, made unit, and weighed by the angle it fills there. So how a surface is cut into
//!   triangles, or how densely its image is laid on it, does not turn its frame.
//! - **Where a mapping mirrors, a vertex is two.** Both sides of a mirrored island may name one
//!   vertex (same place, same coordinates), whose two frames have no mean: it is split, the copies
//!   after the mesh's own vertices ([`Tangents::copies`]).
//!
//! A pixel's frame is the vertices' interpolated and *not* made unit or square again, the bitangent
//! their cross product: what a baker divides by is what a shader must multiply by (integra-render's
//! `model.wgsl`, and integra-model's own texel bake).

use std::collections::HashMap;

use integra_math::elementary::acos;
use integra_math::vec::{add, cross, dot, length, neg, normalize_or_zero, perpendicular, scale, sub, weld_key};

/// A mesh's tangents, and the vertices it had to add for them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tangents {
    /// Per vertex, the added ones after the mesh's own: the unit tangent and the bitangent's sign.
    /// Of a vertex no triangle maps, any direction square to its normal.
    pub tangents: Vec<[f32; 4]>,
    /// Per vertex added, the one it is a copy of.
    pub copies: Vec<u32>,
}

/// What of a mesh its tangents come from.
#[derive(Clone, Copy, Debug)]
pub struct Mapped<'a> {
    /// The surface the tangents lie on, and its unit normals.
    pub positions: &'a [[f32; 3]],
    pub normals: &'a [[f32; 3]],
    /// Texture coordinates, `v` down the image.
    pub uvs: &'a [[f32; 2]],
    /// The mesh as it is asked which of its vertices are one point: its positions and, if it has
    /// any of its own, normals; a morphed mesh's at rest, so that whatever its morphs do the same
    /// vertices are split.
    pub rest: (&'a [[f32; 3]], Option<&'a [[f32; 3]]>),
}

/// The tangents of `triangles` over `mesh`; a triangle naming a vertex that is two is pointed at its
/// own copy.
pub fn tangents(mesh: Mapped, triangles: &mut [[u32; 3]]) -> Tangents {
    let vertices = mesh.positions.len();
    let faces: Vec<Option<Face>> = triangles.iter().map(|t| Face::of(&mesh, *t)).collect();
    let point = welded(&mesh);
    let mut groups = Groups::new(triangles.len() * 3);
    // Two triangles mapped the same way round that share an edge (each running along it its own
    // way) share the frame at both its ends.
    let mut edges: HashMap<(u32, u32, bool), usize> = HashMap::with_capacity(triangles.len() * 3);
    for (t, (tri, face)) in triangles.iter().zip(&faces).enumerate() {
        let Some(face) = face else { continue };
        for k in 0..3 {
            let (from, to) = (point[tri[k] as usize], point[tri[(k + 1) % 3] as usize]);
            if let Some(other) = edges.remove(&(to, from, face.mirrored)) {
                let (o, e) = (other / 3 * 3, other % 3);
                groups.join(t * 3 + k, o + (e + 1) % 3);
                groups.join(t * 3 + (k + 1) % 3, o + e);
            } else {
                edges.insert((from, to, face.mirrored), t * 3 + k);
            }
        }
    }
    let mut sums = vec![[0.0f32; 3]; triangles.len() * 3];
    for (t, (tri, face)) in triangles.iter().zip(&faces).enumerate() {
        let Some(face) = face else { continue };
        for k in 0..3 {
            let v = tri[k] as usize;
            let n = mesh.normals[v];
            let flat = |d: [f32; 3]| normalize_or_zero(sub(d, scale(n, dot(n, d))));
            let at = mesh.positions[v];
            let towards = |i: usize| flat(sub(mesh.positions[tri[(k + i) % 3] as usize], at));
            let angle = acos(dot(towards(1), towards(2)).clamp(-1.0, 1.0));
            let group = groups.find(t * 3 + k);
            sums[group] = add(sums[group], scale(flat(face.along), angle));
        }
    }

    let mut out = Tangents { tangents: vec![[0.0; 4]; vertices], copies: Vec::new() };
    // Each vertex's frames so far: the group it is, and the vertex that has it.
    let mut had: Vec<Vec<(usize, u32)>> = vec![Vec::new(); vertices];
    for (t, face) in faces.iter().enumerate() {
        let Some(face) = face else { continue };
        for k in 0..3 {
            let v = triangles[t][k];
            let group = groups.find(t * 3 + k);
            let known = had[v as usize].iter().find(|(g, _)| *g == group).map(|(_, i)| *i);
            let vertex = known.unwrap_or_else(|| {
                let along = normalize_or_zero(sums[group]);
                let along = if along == [0.0; 3] { perpendicular(mesh.normals[v as usize]) } else { along };
                let tangent = [along[0], along[1], along[2], if face.mirrored { -1.0 } else { 1.0 }];
                let vertex = if had[v as usize].is_empty() {
                    out.tangents[v as usize] = tangent;
                    v
                } else {
                    out.copies.push(v);
                    out.tangents.push(tangent);
                    out.tangents.len() as u32 - 1
                };
                had[v as usize].push((group, vertex));
                vertex
            });
            triangles[t][k] = vertex;
        }
    }
    for v in 0..vertices {
        if had[v].is_empty() {
            let [x, y, z] = perpendicular(mesh.normals[v]);
            out.tangents[v] = [x, y, z, 1.0];
        }
    }
    out
}

/// How a triangle's image lies on it.
struct Face {
    /// The way +u runs over it (not unit).
    along: [f32; 3],
    /// Whether it shows the image mirrored (seen from outside).
    mirrored: bool,
}

impl Face {
    /// None of a triangle whose image has no area, or that has none itself: it turns no frame.
    fn of(mesh: &Mapped, tri: [u32; 3]) -> Option<Face> {
        let [a, b, c] = tri.map(|i| mesh.positions[i as usize]);
        let [p, q, r] = tri.map(|i| mesh.uvs[i as usize]);
        let (e1, e2) = (sub(b, a), sub(c, a));
        let (du1, dv1) = (q[0] - p[0], q[1] - p[1]);
        let (du2, dv2) = (r[0] - p[0], r[1] - p[1]);
        let area = du1 * dv2 - du2 * dv1;
        if area == 0.0 || length(cross(e1, e2)) == 0.0 {
            return None;
        }
        // Counter-clockwise outside is counter-clockwise in an image whose v runs up, which is
        // clockwise (a negative area) in one whose v runs down.
        let mirrored = area > 0.0;
        let along = sub(scale(e1, dv2), scale(e2, dv1));
        Some(Face { along: if mirrored { along } else { neg(along) }, mirrored })
    }
}

/// Per vertex, the first of those that are its point of its surface: same place at rest, same
/// normal, same coordinates.
fn welded(mesh: &Mapped) -> Vec<u32> {
    let (positions, normals) = mesh.rest;
    let mut first = HashMap::with_capacity(positions.len());
    (0..positions.len())
        .map(|i| {
            let normal = normals.map(|n| n[i].map(|c| (c * 1024.0).round() as i32));
            let uv = mesh.uvs[i].map(|c| (c * 65536.0).round() as i32);
            *first.entry((weld_key(positions[i]), normal, uv)).or_insert(i as u32)
        })
        .collect()
}

/// Triangles' corners joined into smooth groups (a union-find).
struct Groups(Vec<usize>);

impl Groups {
    fn new(corners: usize) -> Groups {
        Groups((0..corners).collect())
    }

    fn find(&mut self, mut corner: usize) -> usize {
        while self.0[corner] != corner {
            self.0[corner] = self.0[self.0[corner]];
            corner = self.0[corner];
        }
        corner
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: [f32; 3] = [0.0, 0.0, 1.0];

    fn made(positions: &[[f32; 3]], uvs: &[[f32; 2]], triangles: &mut [[u32; 3]]) -> Tangents {
        let normals = vec![OUT; positions.len()];
        tangents(Mapped { positions, normals: &normals, uvs, rest: (positions, Some(&normals)) }, triangles)
    }

    fn bitangent(t: [f32; 4]) -> [f32; 3] {
        scale(cross(OUT, [t[0], t[1], t[2]]), t[3])
    }

    /// A square facing +z with its image upright on it: +u to the right, the image's top at the top.
    const SQUARE: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];

    #[test]
    fn green_points_up_the_image() {
        let mut quad = [[0, 1, 2], [0, 2, 3]];
        let out = made(&SQUARE, &[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], &mut quad);
        assert!(out.copies.is_empty());
        for t in out.tangents {
            assert_eq!(t, [1.0, 0.0, 0.0, 1.0]);
            assert_eq!(bitangent(t), [0.0, 1.0, 0.0]);
        }
    }

    #[test]
    fn a_mirrored_image_still_has_its_green_up_the_image() {
        // The image's left at the square's right.
        let mut quad = [[0, 1, 2], [0, 2, 3]];
        let out = made(&SQUARE, &[[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]], &mut quad);
        for t in out.tangents {
            assert_eq!(t, [-1.0, 0.0, 0.0, -1.0]);
            assert_eq!(bitangent(t), [0.0, 1.0, 0.0]);
        }
    }

    #[test]
    fn a_vertex_on_a_mirror_line_is_split_in_two() {
        // Two squares side by side, the right one's image the left one's mirrored: the middle's
        // two vertices are both sides'.
        let positions =
            [[-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 1.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]];
        let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [0.0, 0.0]];
        let mut quads = [[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]];
        let out = made(&positions, &uvs, &mut quads);
        assert_eq!(out.copies, [1, 2]);
        assert_eq!(quads, [[0, 1, 2], [0, 2, 3], [6, 4, 5], [6, 5, 7]]);
        for (tri, right) in quads.iter().zip([false, false, true, true]) {
            for &i in tri {
                let t = out.tangents[i as usize];
                assert_eq!(t[0], if right { -1.0 } else { 1.0 }, "vertex {i}");
                assert_eq!(bitangent(t), [0.0, 1.0, 0.0]);
            }
        }
    }

    #[test]
    fn how_a_surface_is_cut_does_not_turn_its_frame() {
        // Two quarters of a disc meeting along an edge, the right one's image sheared so its +u
        // runs another way; the right one is one triangle, or cut in four.
        let disc = |cuts: usize| {
            let mut positions = vec![[0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]];
            let mut uvs = vec![[0.5, 0.5], [0.1, 0.5]];
            let mut triangles = vec![[0, 1, 2]];
            for k in 0..=cuts {
                let a = std::f32::consts::FRAC_PI_2 * (k as f32 / cuts as f32 - 1.0);
                let (x, y) = (a.cos(), a.sin());
                positions.push([x, y, 0.0]);
                uvs.push([0.5 + 0.4 * x, 0.5 - 0.4 * y - 0.3 * x]);
                if k > 0 {
                    triangles.push([0, 1 + k as u32, 2 + k as u32]);
                }
            }
            made(&positions, &uvs, &mut triangles).tangents[0]
        };
        let (whole, cut) = (disc(1), disc(4));
        // Between the two sides' own, whichever way it is cut.
        assert!(whole[0] > 0.9 && whole[1] < -0.2, "{whole:?}");
        assert!((0..4).all(|k| (whole[k] - cut[k]).abs() < 1e-4), "{whole:?} {cut:?}");
    }

    #[test]
    fn a_vertex_nothing_maps_has_a_frame_all_the_same() {
        let out = made(&SQUARE, &[[0.0; 2]; 4], &mut [[0, 1, 2], [0, 2, 3]]);
        for t in out.tangents {
            assert!(dot([t[0], t[1], t[2]], OUT).abs() < 1e-6 && (length([t[0], t[1], t[2]]) - 1.0).abs() < 1e-6);
        }
    }
}
