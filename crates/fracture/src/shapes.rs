//! Shapes to break when trying the fracture out (its tests, its bench, previews): a round mesh
//! and a box, as positions and counter-clockwise triangles.

use std::collections::BTreeMap;

use integra_kernel::math::Vec3;

/// A sphere of radius `radius`: an icosahedron split `splits` times (20 × 4^splits triangles).
pub fn icosphere(radius: f32, splits: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let t = (1.0 + 5.0f32.sqrt()) * 0.5;
    let mut points: Vec<Vec3> = [
        (-1.0, t, 0.0),
        (1.0, t, 0.0),
        (-1.0, -t, 0.0),
        (1.0, -t, 0.0),
        (0.0, -1.0, t),
        (0.0, 1.0, t),
        (0.0, -1.0, -t),
        (0.0, 1.0, -t),
        (t, 0.0, -1.0),
        (t, 0.0, 1.0),
        (-t, 0.0, -1.0),
        (-t, 0.0, 1.0),
    ]
    .iter()
    .map(|&(x, y, z)| Vec3::new(x, y, z).normalize_or_zero())
    .collect();
    let mut triangles: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..splits {
        let mut middles: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        let mut middle = |a: u32, b: u32, points: &mut Vec<Vec3>| {
            *middles.entry((a.min(b), a.max(b))).or_insert_with(|| {
                points.push(((points[a as usize] + points[b as usize]) * 0.5).normalize_or_zero());
                points.len() as u32 - 1
            })
        };
        let mut next = Vec::with_capacity(triangles.len() * 4);
        for [a, b, c] in triangles {
            let (ab, bc, ca) = (middle(a, b, &mut points), middle(b, c, &mut points), middle(c, a, &mut points));
            next.extend_from_slice(&[[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        triangles = next;
    }
    (points.iter().map(|p| (*p * radius).into_array()).collect(), triangles.into_iter().flatten().collect())
}

/// The box `lo..hi`, two triangles a face, each face's corners its own.
pub fn cuboid(lo: [f32; 3], hi: [f32; 3]) -> (Vec<[f32; 3]>, Vec<u32>) {
    let c = |x: bool, y: bool, z: bool| [if x { hi[0] } else { lo[0] }, if y { hi[1] } else { lo[1] }, if z { hi[2] } else { lo[2] }];
    let faces = [
        [c(false, false, false), c(false, false, true), c(false, true, true), c(false, true, false)],
        [c(true, false, false), c(true, true, false), c(true, true, true), c(true, false, true)],
        [c(false, false, false), c(true, false, false), c(true, false, true), c(false, false, true)],
        [c(false, true, false), c(false, true, true), c(true, true, true), c(true, true, false)],
        [c(false, false, false), c(false, true, false), c(true, true, false), c(true, false, false)],
        [c(false, false, true), c(true, false, true), c(true, true, true), c(false, true, true)],
    ];
    let mut points = Vec::new();
    let mut indices = Vec::new();
    for face in faces {
        let base = points.len() as u32;
        points.extend_from_slice(&face);
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (points, indices)
}

/// A ring (a torus) of radius `major` round +Y, its tube `minor` thick: closed, and hollow in
/// the middle, so no convex solid holds it closely. `around` × `across` quads.
pub fn torus(major: f32, minor: f32, around: u32, across: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut points = Vec::new();
    for i in 0..around {
        let (s, c) = integra_kernel::math::sin_cos(i as f32 / around as f32 * std::f32::consts::TAU);
        for j in 0..across {
            let (t, d) = integra_kernel::math::sin_cos(j as f32 / across as f32 * std::f32::consts::TAU);
            let r = major + minor * d;
            points.push([c * r, minor * t, s * r]);
        }
    }
    let at = |i: u32, j: u32| (i % around) * across + j % across;
    let mut indices = Vec::new();
    for i in 0..around {
        for j in 0..across {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            indices.extend_from_slice(&[a, d, c, a, c, b]);
        }
    }
    (points, indices)
}
