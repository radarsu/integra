//! Rocks: a sphere pushed towards a block, lumpy, chiselled flat by random planes (the facets of
//! broken stone), chipped, its base bedded below the ground; coloured from a palette in broad
//! patches, dirtier low down and in hollows, moss on what faces up; occlusion darkest where it
//! meets the ground and in crevices; facet edges kept sharp. Drawn with the stone shading
//! (grain, pits, speckle and lichen), moss weight in `params[0]`.

use integra_math::color::hex_linear;
use integra_math::ease::smoothstep;
use integra_math::random::Rng;
use integra_math::vec;
use serde::Deserialize;

use crate::math::{UP, V3, fbm3, lerp, seeded, v3};
use crate::{Detail, Part, Shading, Vertex, check_colors, check_positive, check_range, colors};

/// The rock's area-weighted vertex normals ([`vec::vertex_normals`]).
fn vertex_normals(positions: &[V3], triangles: &[[u32; 3]]) -> Vec<V3> {
    let points: Vec<[f32; 3]> = positions.iter().map(|p| p.array()).collect();
    let mut normals = vec![[0.0; 3]; points.len()];
    vec::vertex_normals(&points, triangles, &mut normals);
    normals.into_iter().map(V3::from).collect()
}

/// A rock recipe (`"rock": {…}`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rock {
    /// Width, height and depth at scale 1, metres (each seed varies them by `variation`).
    pub size: [f32; 3],
    /// How much each seed varies the size, 0..1.
    #[serde(default = "variation")]
    pub variation: f32,
    /// How lumpy the surface is, as a share of the size.
    #[serde(default = "lumps")]
    pub lumps: f32,
    /// 0: a rounded stone (a pebble, a glacial boulder); 1: a block with squarish shoulders.
    #[serde(default = "block")]
    pub block: f32,
    /// Small chips and pits over the faces, as a share of the size.
    #[serde(default = "chips")]
    pub chips: f32,
    /// Flat facets cut into it.
    #[serde(default = "facets")]
    pub facets: [u32; 2],
    /// How deep the facets cut, as a share of the size.
    #[serde(default = "cut")]
    pub cut: f32,
    /// How much of the height is below the ground (bedded in).
    #[serde(default = "bed")]
    pub bed: f32,
    /// Stone colours `#rrggbb`.
    pub colors: Vec<String>,
    #[serde(default)]
    pub moss: Option<Moss>,
}

/// Moss (or lichen, or snow) on the faces that look up.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Moss {
    pub color: String,
    /// How much of the upward faces it covers, 0..1.
    pub amount: f32,
}

fn variation() -> f32 {
    0.25
}
fn lumps() -> f32 {
    0.12
}
fn block() -> f32 {
    0.4
}
fn chips() -> f32 {
    0.012
}
fn facets() -> [u32; 2] {
    [6, 10]
}
fn cut() -> f32 {
    0.12
}
fn bed() -> f32 {
    0.2
}

impl Rock {
    pub(crate) fn validate(&self) -> Result<(), String> {
        for (i, s) in self.size.iter().enumerate() {
            check_positive(&format!("size[{i}]"), *s)?;
        }
        check_colors("colors", &self.colors)?;
        check_range("facets", [self.facets[0] as f32, self.facets[1] as f32])?;
        if self.facets[1] > 64 {
            return Err("facets: at most 64".into());
        }
        if !(0.0..=1.0).contains(&self.block) {
            return Err("block: 0 to 1".into());
        }
        if !(0.0..0.9).contains(&self.bed) {
            return Err("bed: 0 to 0.9 of the height".into());
        }
        if let Some(m) = &self.moss {
            check_colors("moss.color", std::slice::from_ref(&m.color))?;
        }
        Ok(())
    }
}

pub(crate) fn build(rock: &Rock, seed: u64, detail: Detail) -> Vec<Part> {
    let mut r = seeded(seed);
    let subdivisions = match detail {
        Detail::Full => 4,
        Detail::Far => 3,
        Detail::Distant => 2,
        Detail::Horizon => 1,
    };
    let (mut positions, triangles) = icosphere(subdivisions);
    let vary = |r: &mut Rng| 1.0 + r.signed() * rock.variation;
    let half = v3(rock.size[0] * vary(&mut r), rock.size[1] * vary(&mut r), rock.size[2] * vary(&mut r)) * 0.5;
    let noise_seed = r.next_u64() as u32;
    // The body: the sphere pushed out towards a box (squarish shoulders), then lumps pushed in
    // and out along it.
    let q = 2.0 + 6.0 * rock.block;
    let tilt = v3(r.signed(), r.signed() * 0.3, r.signed()).normalize_or(UP);
    let spin = r.signed() * 0.5;
    for p in &mut positions {
        let d = p.rotate(tilt, spin);
        let k = (d.x.abs().powf(q) + d.y.abs().powf(q) + d.z.abs().powf(q)).powf(1.0 / q);
        let boxed = d * (1.0 / k.max(1e-4));
        let n = fbm3(*p * 1.7, 4, noise_seed);
        *p = boxed.rotate(tilt, -spin).mul_each(half) * (1.0 + n * rock.lumps * 2.0);
    }
    // Facets: everything beyond a plane is pressed onto it, as if split off along a cleavage.
    let mut planes = Vec::new();
    for _ in 0..r.range_u32(rock.facets[0], rock.facets[1]) {
        let mut n = V3::from(r.direction());
        // Fewer facets underneath, where nobody looks.
        if n.y < -0.3 {
            n.y = -n.y;
        }
        let reach = positions.iter().map(|p| p.dot(n)).fold(f32::MIN, f32::max);
        let depth = reach * (1.0 - rock.cut * (0.3 + 0.7 * r.unit()) * 2.0);
        planes.push((n, depth));
    }
    // A few passes, so a point pressed by one plane back over another settles where they meet
    // (an edge) instead of folding the surface.
    for _ in 0..4 {
        for p in &mut positions {
            for &(n, d) in &planes {
                let over = p.dot(n) - d;
                if over > 0.0 {
                    *p = *p - n * over;
                }
            }
        }
    }
    // Chips and pits: fine noise over everything, so no face is perfectly flat.
    let size = half.x.max(half.y).max(half.z) * 2.0;
    if rock.chips > 0.0 {
        let normals = vertex_normals(&positions, &triangles);
        for (p, n) in positions.iter_mut().zip(&normals) {
            let c = fbm3(*p * (4.0 / size.max(0.1)) + v3(3.1, 7.7, 1.3), 4, noise_seed ^ 0x3c);
            *p = *p + *n * (c * rock.chips * size);
        }
    }
    // Bedded: the lowest part flattened below the ground, sunk by `bed` of the height.
    let low = positions.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let high = positions.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let ground = low + (high - low) * rock.bed;
    let floor = ground - (high - low) * 0.05;
    for p in &mut positions {
        p.y = p.y.max(floor) - ground;
    }
    let smooth = vertex_normals(&positions, &triangles);
    // How much each vertex sits in a hollow (below the average of its neighbours): crevices
    // between facets see less sky and hold dirt.
    let cavity = cavities(&positions, &triangles, &smooth, size);

    let palette = colors(&rock.colors);
    let moss = rock.moss.as_ref().map(|m| (hex_linear(&m.color).unwrap_or([0.2, 0.3, 0.1]), m.amount));
    let top = high - ground;
    // Per vertex: colour, occlusion, parameters; then one vertex per corner where facets meet at
    // an edge (normals split there), shared elsewhere.
    let mut shaded = Vec::with_capacity(positions.len());
    for (i, (p, n)) in positions.iter().zip(&smooth).enumerate() {
        let tone = smoothstep(-0.45, 0.45, fbm3(*p * (1.6 / size.max(0.1)), 3, noise_seed ^ 0x55));
        let pick = |t: f32| {
            let x = t * (palette.len() - 1) as f32;
            let k = (x.floor() as usize).min(palette.len().saturating_sub(2));
            let f = x - k as f32;
            let b = *palette.get(k + 1).unwrap_or(&palette[k]);
            [0, 1, 2].map(|c| lerp(palette[k][c], b[c], f))
        };
        let mut color = pick(tone);
        let height = (p.y / top.max(0.05)).clamp(0.0, 1.0);
        // Darker and browner where it meets the earth, and in its hollows.
        let dirt = (1.0 - smoothstep(0.0, 0.3, height)) * 0.35 + cavity[i] * 0.4;
        color = [0, 1, 2].map(|c| color[c] * (1.0 - dirt * [0.45, 0.5, 0.6][c]));
        let mut cover = 0.0;
        if let Some((moss_color, amount)) = moss {
            let patchy = fbm3(*p * (3.0 / size.max(0.1)), 3, noise_seed ^ 0xa5) * 0.5 + 0.5;
            let up = n.dot(UP);
            cover = smoothstep(0.78 - amount * 0.6, 1.0 - amount * 0.4, up * 0.65 + patchy * 0.55 + cavity[i] * 0.2)
                * amount.min(1.0)
                * smoothstep(0.05, 0.35, height + 0.2);
            color = [0, 1, 2].map(|c| lerp(color[c], moss_color[c], cover));
        }
        // Where it meets the ground, and its underside, see little sky.
        let occlusion = lerp(0.4, 1.0, smoothstep(-0.05, 0.5, height))
            * lerp(0.65, 1.0, (n.y * 0.5 + 0.5).sqrt())
            * (1.0 - 0.45 * cavity[i]);
        shaded.push((color, occlusion, [cover, 0.0, 0.0]));
    }

    let mut part = Part::new(Shading::Stone);
    let corners = crease_normals(&positions, &triangles, 0.78);
    let mut index_of: std::collections::HashMap<(u32, [i32; 3]), u32> = std::collections::HashMap::new();
    for (t, tri) in triangles.iter().enumerate() {
        for (c, &v) in tri.iter().enumerate() {
            let n = corners[t * 3 + c];
            let key = (v, [n.x, n.y, n.z].map(|x| (x * 64.0).round() as i32));
            let next = part.vertices.len() as u32;
            let index = *index_of.entry(key).or_insert_with(|| {
                let (color, occlusion, params) = shaded[v as usize];
                part.vertices.push(Vertex {
                    position: positions[v as usize].array(),
                    normal: n.array(),
                    color,
                    occlusion,
                    sway: 0.0,
                    params,
                });
                next
            });
            part.indices.push(index);
        }
    }
    vec![part]
}

/// Normals per triangle corner: the area-weighted average of the faces round the vertex that
/// turn less than `acos(threshold)` from this corner's face, so facet edges stay sharp and
/// curved faces smooth.
fn crease_normals(positions: &[V3], triangles: &[[u32; 3]], threshold: f32) -> Vec<V3> {
    let faces: Vec<V3> = triangles
        .iter()
        .map(|&[a, b, c]| {
            let (pa, pb, pc) = (positions[a as usize], positions[b as usize], positions[c as usize]);
            (pb - pa).cross(pc - pa)
        })
        .collect();
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); positions.len()];
    for (t, tri) in triangles.iter().enumerate() {
        for &v in tri {
            around[v as usize].push(t);
        }
    }
    let mut out = Vec::with_capacity(triangles.len() * 3);
    for (t, tri) in triangles.iter().enumerate() {
        let own = faces[t].normalize_or(UP);
        for &v in tri {
            let mut sum = V3::default();
            for &f in &around[v as usize] {
                if faces[f].normalize_or(UP).dot(own) >= threshold {
                    sum = sum + faces[f];
                }
            }
            out.push(sum.normalize_or(own));
        }
    }
    out
}

/// 0..1 per vertex: how far it lies below the mean of its neighbours, along its normal, as a
/// share of the rock's `size` (scaled so a sharp crevice is about 1).
fn cavities(positions: &[V3], triangles: &[[u32; 3]], normals: &[V3], size: f32) -> Vec<f32> {
    let mut sum = vec![V3::default(); positions.len()];
    let mut count = vec![0u32; positions.len()];
    for &[a, b, c] in triangles {
        for (x, y) in [(a, b), (b, c), (c, a)] {
            sum[x as usize] = sum[x as usize] + positions[y as usize];
            count[x as usize] += 1;
            sum[y as usize] = sum[y as usize] + positions[x as usize];
            count[y as usize] += 1;
        }
    }
    positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mean = sum[i] * (1.0 / count[i].max(1) as f32);
            let below = (mean - *p).dot(normals[i]);
            smoothstep(0.0, 0.012 * size.max(0.1), below)
        })
        .collect()
}

/// A unit icosphere: vertices, and triangles counter-clockwise seen from outside.
fn icosphere(subdivisions: u32) -> (Vec<V3>, Vec<[u32; 3]>) {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut vertices: Vec<V3> = [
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
    .map(|&(x, y, z)| v3(x, y, z).normalize_or(UP))
    .collect();
    let mut faces: Vec<[u32; 3]> = vec![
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
    for _ in 0..subdivisions {
        let mut midpoints = std::collections::BTreeMap::new();
        let mut midpoint = |a: u32, b: u32, vertices: &mut Vec<V3>| -> u32 {
            let key = (a.min(b), a.max(b));
            *midpoints.entry(key).or_insert_with(|| {
                vertices.push(((vertices[a as usize] + vertices[b as usize]) * 0.5).normalize_or(UP));
                (vertices.len() - 1) as u32
            })
        };
        let mut next = Vec::with_capacity(faces.len() * 4);
        for [a, b, c] in faces {
            let ab = midpoint(a, b, &mut vertices);
            let bc = midpoint(b, c, &mut vertices);
            let ca = midpoint(c, a, &mut vertices);
            next.extend_from_slice(&[[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = next;
    }
    (vertices, faces)
}
